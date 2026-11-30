use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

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

/// Open Graph 社交媒体元信息，用于分享卡片标题、摘要与预览图。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenGraph {
    pub title: Option<String>,
    pub description: Option<String>,
    pub kind: Option<String>,
    pub url: Option<String>,
    pub image: Option<String>,
    pub site_name: Option<String>,
    pub locale: Option<String>,
}

/// Twitter Card 元信息。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TwitterCard {
    pub card: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<String>,
    pub site: Option<String>,
}

/// 跨模板与服务端渲染页面共享的 `<head>` SEO 与社交元信息模型。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageHead {
    pub title: Option<String>,
    pub description: Option<String>,
    pub canonical: Option<String>,
    pub alternates: Vec<HeadAlternate>,
    pub robots: Option<String>,
    pub og: OpenGraph,
    pub twitter: TwitterCard,
    /// 已做 `<script>` 防注入转义的 JSON-LD 文本片段。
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

    pub fn meta(mut self, name: impl Into<String>, content: impl Into<String>) -> Self {
        self.extra_meta.push((name.into(), content.into()));
        self
    }

    /// 渲染为可直接嵌入 `<head>` 的安全 HTML 标签片段（不包含 `<head>` 包裹标签）。
    pub fn render_html(&self) -> String {
        let mut out = String::new();
        if let Some(title) = &self.title {
            let _ = write!(out, "<title>{}</title>", escape_html_text(title));
        }
        if let Some(desc) = &self.description {
            write_meta_name(&mut out, "description", desc);
        }
        if let Some(robots) = &self.robots {
            write_meta_name(&mut out, "robots", robots);
        }
        if let Some(canonical) = &self.canonical {
            let _ = write!(
                out,
                "<link rel=\"canonical\" href=\"{}\">",
                escape_html_attr(canonical)
            );
        }
        for alt in &self.alternates {
            let _ = write!(
                out,
                "<link rel=\"alternate\" hreflang=\"{}\" href=\"{}\">",
                escape_html_attr(&alt.hreflang),
                escape_html_attr(&alt.href)
            );
        }
        write_og(&mut out, &self.og);
        write_twitter(&mut out, &self.twitter);
        for (name, content) in &self.extra_meta {
            write_meta_name(&mut out, name, content);
        }
        for payload in &self.json_ld {
            let safe = escape_json_ld_raw(payload);
            let _ = write!(out, "<script type=\"application/ld+json\">{safe}</script>");
        }
        out
    }
}

/// 将任意可序列化结构输出为可安全嵌入 `<script type="application/ld+json">` 的 JSON 文本。
/// 将 `<`、`>`、`&` 与行分隔符转义为标准 JSON Unicode 转义，阻断 `</script>` 与 HTML 注释逃逸。
pub fn serialize_json_ld<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    let raw = serde_json::to_string(value)?;
    Ok(escape_json_ld_raw(&raw))
}

/// 对已序列化的 JSON-LD 字符串执行 `<script>` 上下文安全转义，避免闭合脚本标签或 JS 行终止符注入。
pub fn escape_json_ld_raw(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

fn write_og(out: &mut String, og: &OpenGraph) {
    if let Some(v) = &og.title {
        write_meta_property(out, "og:title", v);
    }
    if let Some(v) = &og.description {
        write_meta_property(out, "og:description", v);
    }
    if let Some(v) = &og.kind {
        write_meta_property(out, "og:type", v);
    }
    if let Some(v) = &og.url {
        write_meta_property(out, "og:url", v);
    }
    if let Some(v) = &og.image {
        write_meta_property(out, "og:image", v);
    }
    if let Some(v) = &og.site_name {
        write_meta_property(out, "og:site_name", v);
    }
    if let Some(v) = &og.locale {
        write_meta_property(out, "og:locale", v);
    }
}

fn write_twitter(out: &mut String, tw: &TwitterCard) {
    if let Some(v) = &tw.card {
        write_meta_name(out, "twitter:card", v);
    }
    if let Some(v) = &tw.title {
        write_meta_name(out, "twitter:title", v);
    }
    if let Some(v) = &tw.description {
        write_meta_name(out, "twitter:description", v);
    }
    if let Some(v) = &tw.image {
        write_meta_name(out, "twitter:image", v);
    }
    if let Some(v) = &tw.site {
        write_meta_name(out, "twitter:site", v);
    }
}

fn write_meta_name(out: &mut String, name: &str, content: &str) {
    let _ = write!(
        out,
        "<meta name=\"{}\" content=\"{}\">",
        escape_html_attr(name),
        escape_html_attr(content)
    );
}

fn write_meta_property(out: &mut String, property: &str, content: &str) {
    let _ = write!(
        out,
        "<meta property=\"{}\" content=\"{}\">",
        escape_html_attr(property),
        escape_html_attr(content)
    );
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_html_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_seo_tags_and_escapes_script_injection() {
        let head = PageHead::new()
            .title("News & <Sports>")
            .description("Live \"odds\" & scores")
            .canonical("https://example.test/en/news")
            .alternate("en", "https://example.test/en/news")
            .alternate("ar", "https://example.test/ar/news")
            .robots("index,follow")
            .og(OpenGraph {
                title: Some("OG Title".into()),
                kind: Some("article".into()),
                ..Default::default()
            })
            .twitter(TwitterCard {
                card: Some("summary_large_image".into()),
                ..Default::default()
            })
            .json_ld(&serde_json::json!({
                "@context": "https://schema.org",
                "name": "</script><script>alert(1)</script>&\u{2028}"
            }))
            .unwrap();

        let html = head.render_html();
        assert!(html.contains("<title>News &amp; &lt;Sports&gt;</title>"));
        assert!(html.contains(
            "<meta name=\"description\" content=\"Live &quot;odds&quot; &amp; scores\">"
        ));
        assert!(html.contains("<link rel=\"canonical\" href=\"https://example.test/en/news\">"));
        assert!(html.contains(
            "<link rel=\"alternate\" hreflang=\"ar\" href=\"https://example.test/ar/news\">"
        ));
        assert!(html.contains("<meta property=\"og:title\" content=\"OG Title\">"));
        assert!(html.contains("<meta name=\"twitter:card\" content=\"summary_large_image\">"));
        assert!(!html.contains("</script><script>"));
        assert!(html.contains("\\u003c/script\\u003e\\u003cscript\\u003e"));
        assert!(html.contains("\\u0026\\u2028"));

        // 转义结果必须是合法 JSON 且解析回原始文本。
        let parsed: serde_json::Value = serde_json::from_str(&head.json_ld[0]).unwrap();
        assert_eq!(
            parsed["name"],
            "</script><script>alert(1)</script>&\u{2028}"
        );
    }
}
