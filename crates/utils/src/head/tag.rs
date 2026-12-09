use super::escape_json_ld_raw;
use crate::text::escape_html_attr;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

/// 渲染单个 `<head>` 标签时的属性名校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadTagError {
    InvalidAttribute(String),
}

impl Display for HeadTagError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for HeadTagError {}

/// 统一 HTML `<head>` 标签模型，供 `PageHead`、`kxed-livecell` 与模板层共用同一套去重与安全转义实现。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadTag {
    Meta(BTreeMap<String, String>),
    Link(BTreeMap<String, String>),
    Style {
        attributes: BTreeMap<String, String>,
        content: Cow<'static, str>,
    },
    Script {
        attributes: BTreeMap<String, String>,
        content: Option<Cow<'static, str>>,
    },
}

#[derive(Debug, PartialEq, Eq)]
enum HeadKey {
    Charset,
    MetaName(String, Option<String>),
    MetaProperty(String),
    MetaHttpEquiv(String),
    Canonical,
    Icon,
    AlternateHreflang(String),
}

impl HeadTag {
    pub fn charset(value: impl Into<String>) -> Self {
        Self::Meta(BTreeMap::from([("charset".to_string(), value.into())]))
    }

    pub fn meta_name(name: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Meta(BTreeMap::from([
            ("content".to_string(), content.into()),
            ("name".to_string(), name.into()),
        ]))
    }

    pub fn meta_property(property: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Meta(BTreeMap::from([
            ("content".to_string(), content.into()),
            ("property".to_string(), property.into()),
        ]))
    }

    pub fn link(rel: impl Into<String>, href: impl Into<String>) -> Self {
        Self::Link(BTreeMap::from([
            ("href".to_string(), href.into()),
            ("rel".to_string(), rel.into()),
        ]))
    }

    pub fn canonical(href: impl Into<String>) -> Self {
        Self::link("canonical", href)
    }

    pub fn icon(href: impl Into<String>) -> Self {
        Self::link("icon", href)
    }

    pub fn icon_svg(href: impl Into<String>) -> Self {
        Self::Link(BTreeMap::from([
            ("href".to_string(), href.into()),
            ("rel".to_string(), "icon".to_string()),
            ("type".to_string(), "image/svg+xml".to_string()),
        ]))
    }

    pub fn alternate_hreflang(hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        Self::Link(BTreeMap::from([
            ("href".to_string(), href.into()),
            ("hreflang".to_string(), hreflang.into()),
            ("rel".to_string(), "alternate".to_string()),
        ]))
    }

    pub fn inline_script(content: impl Into<Cow<'static, str>>) -> Self {
        Self::Script {
            attributes: BTreeMap::new(),
            content: Some(content.into()),
        }
    }

    pub fn inline_style(content: impl Into<Cow<'static, str>>) -> Self {
        Self::Style {
            attributes: BTreeMap::new(),
            content: content.into(),
        }
    }

    /// 序列化 JSON-LD 为 `<script type="application/ld+json">`，输出时按 JSON 规则转义 raw-text 危险字符。
    pub fn json_ld(value: &serde_json::Value) -> Self {
        let json = serde_json::to_string(value).expect("JSON-LD value always serializes");
        Self::json_ld_raw(json)
    }

    /// 包装已序列化的 JSON-LD 字符串为 `<script type="application/ld+json">`，渲染时仍执行 JSON 安全转义。
    pub fn json_ld_raw(json: impl Into<Cow<'static, str>>) -> Self {
        Self::Script {
            attributes: BTreeMap::from([("type".to_string(), "application/ld+json".to_string())]),
            content: Some(json.into()),
        }
    }

    pub fn attributes(&self) -> &BTreeMap<String, String> {
        match self {
            Self::Meta(attributes)
            | Self::Link(attributes)
            | Self::Script { attributes, .. }
            | Self::Style { attributes, .. } => attributes,
        }
    }

    pub fn attributes_mut(&mut self) -> Option<&mut BTreeMap<String, String>> {
        match self {
            Self::Meta(attributes)
            | Self::Link(attributes)
            | Self::Script { attributes, .. }
            | Self::Style { attributes, .. } => Some(attributes),
        }
    }

    /// 按唯一键写入或覆盖一个 head 标签：同 `charset`、同 `meta[name]`（按 `media` 区分）、同 `meta[property]`、同 `meta[http-equiv]`、`link[rel="canonical"]` 与同 `link[rel="alternate"][hreflang]` 原地替换旧项并清理重复项，其余标签直接追加。
    pub fn upsert(head: &mut Vec<Self>, tag: Self) {
        let Some(key) = tag.dedup_key() else {
            head.push(tag);
            return;
        };
        let mut pending = Some(tag);
        let mut index = 0;
        while index < head.len() {
            if head[index].dedup_key().as_ref() == Some(&key) {
                if let Some(replacement) = pending.take() {
                    head[index] = replacement;
                    index += 1;
                } else {
                    head.remove(index);
                }
            } else {
                index += 1;
            }
        }
        if let Some(tag) = pending {
            head.push(tag);
        }
    }

    /// 依次把一组标签合并进 `head`，可去重标签自动覆盖既有值。
    pub fn merge(head: &mut Vec<Self>, tags: impl IntoIterator<Item = Self>) {
        for tag in tags {
            Self::upsert(head, tag);
        }
    }

    /// 是否为同步配色脚本 `assets/theme.js`：没有 runtime 的宿主页面只带它，跟随访客选过的明暗方案。
    pub fn is_theme_script(&self) -> bool {
        matches!(self, Self::Script { attributes, .. }
            if attributes.get("data-kxed-asset").is_some_and(|key| key.starts_with("script:file:assets/theme.js:")))
    }

    /// 单独渲染一个 head 元素，供没有页面连接、不经 `Document` 输出的宿主页面使用。
    pub fn to_html(&self) -> Result<String, HeadTagError> {
        validate_attributes(self.attributes())?;
        let mut output = String::new();
        self.write_html(&mut output);
        Ok(output)
    }

    /// 将当前标签直接写入已校验上下文的 HTML 输出缓冲区。
    pub fn write_html(&self, output: &mut String) {
        match self {
            Self::Meta(attributes) => write_void_tag(output, "meta", attributes),
            Self::Link(attributes) => write_void_tag(output, "link", attributes),
            Self::Style {
                attributes,
                content,
            } => {
                output.push_str("<style");
                write_attributes(output, attributes);
                output.push('>');
                output.push_str(&escape_raw_end_tag(content, "style", "\\3C "));
                output.push_str("</style>");
            }
            Self::Script {
                attributes,
                content,
            } => {
                output.push_str("<script");
                write_attributes(output, attributes);
                output.push('>');
                if let Some(content) = content {
                    if is_json_script(attributes) {
                        output.push_str(&escape_json_ld_raw(content));
                    } else {
                        output.push_str(&escape_js_script(content));
                    }
                }
                output.push_str("</script>");
            }
        }
    }

    fn dedup_key(&self) -> Option<HeadKey> {
        match self {
            Self::Meta(attributes) => {
                if attributes.contains_key("charset") {
                    Some(HeadKey::Charset)
                } else if let Some(name) = attributes.get("name") {
                    Some(HeadKey::MetaName(
                        name.to_ascii_lowercase(),
                        attributes.get("media").cloned(),
                    ))
                } else if let Some(property) = attributes.get("property") {
                    Some(HeadKey::MetaProperty(property.to_ascii_lowercase()))
                } else {
                    attributes
                        .get("http-equiv")
                        .map(|http_equiv| HeadKey::MetaHttpEquiv(http_equiv.to_ascii_lowercase()))
                }
            }
            Self::Link(attributes) => {
                let rel = attributes.get("rel")?.to_ascii_lowercase();
                if rel == "canonical" {
                    Some(HeadKey::Canonical)
                } else if rel == "icon" || rel == "shortcut icon" {
                    Some(HeadKey::Icon)
                } else if rel == "alternate" {
                    attributes
                        .get("hreflang")
                        .map(|lang| HeadKey::AlternateHreflang(lang.to_ascii_lowercase()))
                } else {
                    None
                }
            }
            Self::Style { .. } | Self::Script { .. } => None,
        }
    }
}

fn validate_attributes(attributes: &BTreeMap<String, String>) -> Result<(), HeadTagError> {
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

fn write_attributes(output: &mut String, attributes: &BTreeMap<String, String>) {
    for (name, value) in attributes {
        output.push(' ');
        output.push_str(&escape_html_attr(name));
        output.push_str("=\"");
        output.push_str(&escape_html_attr(value));
        output.push('"');
    }
}

fn is_json_script(attributes: &BTreeMap<String, String>) -> bool {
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
fn escape_js_script(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut output = String::with_capacity(content.len());
    let mut cursor = 0;
    while let Some(relative) = content[cursor..].find('<') {
        let index = cursor + relative;
        let rest = &bytes[index..];
        let is_end_tag = rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"</script");
        let is_comment_open = rest.starts_with(b"<!--");
        output.push_str(&content[cursor..index]);
        if is_end_tag || is_comment_open {
            output.push_str("\\x3c");
        } else {
            output.push('<');
        }
        cursor = index + 1;
    }
    output.push_str(&content[cursor..]);
    output
}

fn escape_raw_end_tag(content: &str, tag: &str, escaped_less_than: &str) -> String {
    let lower = content.to_ascii_lowercase();
    let needle = format!("</{tag}");
    let mut output = String::with_capacity(content.len());
    let mut cursor = 0;
    while let Some(relative) = lower[cursor..].find(&needle) {
        let index = cursor + relative;
        output.push_str(&content[cursor..index]);
        output.push_str(escaped_less_than);
        cursor = index + 1;
    }
    output.push_str(&content[cursor..]);
    output
}

fn write_void_tag(output: &mut String, name: &str, attributes: &BTreeMap<String, String>) {
    output.push('<');
    output.push_str(name);
    write_attributes(output, attributes);
    output.push('>');
}
