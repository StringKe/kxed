mod json_ld;
mod render;
mod tag;
mod tag_write;
#[cfg(test)]
mod tests;

pub use json_ld::{ArticleJsonLd, SoftwareJsonLd};
pub use tag::{HeadTag, HeadTagError};

use kxed_view_core::{HtmlBuffer, RenderSink, RenderSsr};
use serde::{Deserialize, Deserializer, Serialize};

/// 单条多语言或跨区域 `<link rel="alternate" hreflang="..." href="...">` 声明。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadAlternate {
    pub hreflang: String,
    pub href: String,
}

impl HeadAlternate {
    pub fn new(hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        Self {
            hreflang: hreflang.into(),
            href: href.into(),
        }
    }
}

/// 单条 `<link rel="preload" href="..." as="...">` 关键资源预加载声明。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadPreload {
    pub href: String,
    pub r#as: String,
    #[serde(default)]
    pub crossorigin: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

impl HeadPreload {
    pub fn new(href: impl Into<String>, r#as: impl Into<String>) -> Self {
        Self {
            href: href.into(),
            r#as: r#as.into(),
            crossorigin: None,
            mime_type: None,
        }
    }

    pub fn crossorigin(mut self, value: impl Into<String>) -> Self {
        self.crossorigin = Some(value.into());
        self
    }

    pub fn mime_type(mut self, value: impl Into<String>) -> Self {
        self.mime_type = Some(value.into());
        self
    }
}

/// Open Graph 社交媒体元信息，用于分享卡片标题、摘要、预览图与文章时间。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenGraph {
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(alias = "type")]
    pub kind: Option<String>,
    pub url: Option<String>,
    pub image: Option<String>,
    pub image_alt: Option<String>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub published_time: Option<String>,
    pub modified_time: Option<String>,
    pub site_name: Option<String>,
    pub locale: Option<String>,
}

/// Twitter Card 元信息。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TwitterCard {
    pub card: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<String>,
    pub site: Option<String>,
}

/// 跨模板、Livecell 与服务端渲染页面共享的统一 `<head>` SEO 与社交元信息模型。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageHead {
    pub title: Option<String>,
    pub description: Option<String>,
    pub canonical: Option<String>,
    pub alternates: Vec<HeadAlternate>,
    pub markdown_alternate: Option<String>,
    pub preloads: Vec<HeadPreload>,
    pub robots: Option<String>,
    pub og: OpenGraph,
    pub twitter: TwitterCard,
    /// 已做 `<script>` 防注入转义的 JSON-LD 文本片段（反序列化兼容原始 JSON 字符串与结构化 JSON 值）。
    #[serde(deserialize_with = "deserialize_json_ld_entries")]
    pub json_ld: Vec<String>,
    /// 额外的 `<meta name="..." content="...">` 键值对。
    pub extra_meta: Vec<(String, String)>,
}

impl PageHead {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, value: impl Into<String>) -> Self {
        self.title = Some(value.into());
        self
    }

    pub fn description(mut self, value: impl Into<String>) -> Self {
        self.description = Some(value.into());
        self
    }

    pub fn canonical(mut self, href: impl Into<String>) -> Self {
        self.canonical = Some(href.into());
        self
    }

    pub fn alternate(mut self, hreflang: impl Into<String>, href: impl Into<String>) -> Self {
        self.alternates.push(HeadAlternate::new(hreflang, href));
        self
    }

    pub fn markdown_alternate(mut self, href: impl Into<String>) -> Self {
        self.markdown_alternate = Some(href.into());
        self
    }

    pub fn preload(mut self, preload: HeadPreload) -> Self {
        self.preloads.push(preload);
        self
    }

    pub fn robots(mut self, directives: impl Into<String>) -> Self {
        self.robots = Some(directives.into());
        self
    }

    pub fn og(mut self, og: OpenGraph) -> Self {
        self.og = og;
        self
    }

    pub fn twitter(mut self, twitter: TwitterCard) -> Self {
        self.twitter = twitter;
        self
    }

    pub fn json_ld<T: Serialize>(mut self, value: &T) -> Result<Self, serde_json::Error> {
        self.json_ld.push(serialize_json_ld(value)?);
        Ok(self)
    }

    pub fn json_ld_raw(mut self, raw: impl AsRef<str>) -> Self {
        self.json_ld.push(escape_json_ld_raw(raw.as_ref()));
        self
    }

    pub fn json_ld_breadcrumbs(mut self, items: &[(&str, &str)]) -> Self {
        self.json_ld.push(json_ld::breadcrumbs(items));
        self
    }

    pub fn json_ld_article(mut self, article: &ArticleJsonLd<'_>) -> Self {
        self.json_ld.push(json_ld::article(article));
        self
    }

    pub fn json_ld_faq(mut self, items: &[(&str, &str)]) -> Self {
        self.json_ld.push(json_ld::faq(items));
        self
    }

    pub fn json_ld_software(mut self, app: &SoftwareJsonLd<'_>) -> Self {
        self.json_ld.push(json_ld::software(app));
        self
    }

    pub fn meta(mut self, name: impl Into<String>, content: impl Into<String>) -> Self {
        self.extra_meta.push((name.into(), content.into()));
        self
    }

    /// 将 `<head>` 标签片段直接写入共享 [`HtmlBuffer`]（不包含 `<head>` 包裹标签），零中间分配。
    pub fn write_to_buffer(&self, buf: &mut HtmlBuffer) {
        render::write_head_html(self, buf);
    }

    /// 渲染为可直接嵌入 `<head>` 的安全 HTML 标签片段（不包含 `<head>` 包裹标签）。
    pub fn render_html(&self) -> String {
        let mut buf = HtmlBuffer::new();
        self.write_to_buffer(&mut buf);
        buf.into_string()
    }

    /// 转换为统一 [`HeadTag`] 列表（`<title>` 由文档标题控制，不含在此列表中）。
    pub fn to_head_tags(&self) -> Vec<HeadTag> {
        render::to_head_tags(self)
    }
}

impl RenderSsr for PageHead {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.write_to_buffer(sink.buf);
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonLdEntry {
    Raw(String),
    Structured(serde_json::Value),
}

fn deserialize_json_ld_entries<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let entries = Vec::<JsonLdEntry>::deserialize(deserializer)?;
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            JsonLdEntry::Raw(raw) => out.push(escape_json_ld_raw(&raw)),
            JsonLdEntry::Structured(value) => {
                out.push(serialize_json_ld(&value).map_err(serde::de::Error::custom)?);
            }
        }
    }
    Ok(out)
}

/// 将任意可序列化结构输出为可安全嵌入 `<script type="application/ld+json">` 的 JSON 文本。
/// 将 `<`、`>`、`&` 与行分隔符转义为标准 JSON Unicode 转义，阻断 `</script>` 与 HTML 注释逃逸。
pub fn serialize_json_ld<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    let raw = serde_json::to_string(value)?;
    Ok(escape_json_ld_raw(&raw))
}

/// 对已序列化的 JSON-LD 字符串执行 `<script>` 上下文安全转义，避免闭合脚本标签或 JS 行终止符注入。
pub fn escape_json_ld_raw(raw: &str) -> String {
    let mut buf = HtmlBuffer::with_capacity(raw.len());
    write_json_ld_escaped(&mut buf, raw);
    buf.into_string()
}

pub(super) fn write_json_ld_escaped(buf: &mut HtmlBuffer, raw: &str) {
    if !raw.contains(['<', '>', '&', '\u{2028}', '\u{2029}']) {
        buf.push_raw(raw);
        return;
    }
    write_json_ld_escaped_slow(buf, raw);
}

#[cold]
#[inline(never)]
fn write_json_ld_escaped_slow(buf: &mut HtmlBuffer, raw: &str) {
    buf.reserve(raw.len() + 16);
    let mut last = 0usize;
    for (idx, ch) in raw.char_indices() {
        let esc = match ch {
            '<' => "\\u003c",
            '>' => "\\u003e",
            '&' => "\\u0026",
            '\u{2028}' => "\\u2028",
            '\u{2029}' => "\\u2029",
            _ => continue,
        };
        if last < idx {
            buf.push_raw(&raw[last..idx]);
        }
        buf.push_static(esc);
        last = idx + ch.len_utf8();
    }
    if last < raw.len() {
        buf.push_raw(&raw[last..]);
    }
}
