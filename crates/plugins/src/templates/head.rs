use kxed_core::{serialize_json_ld, HeadAlternate, HeadPreload, OpenGraph, PageHead, TwitterCard};
use minijinja::{Environment, ErrorKind, Value};
use serde::Deserialize;

/// 在模板环境预装安全 JSON-LD 过滤器与 `PageHead` 渲染入口。
pub(crate) fn install(env: &mut Environment<'static>) {
    env.add_filter("json_ld", json_ld_filter);
    env.add_filter("page_head", render_head_value);
    env.add_function("render_head", render_head_value);
}

/// 将任意模板值序列化为 `<script type="application/ld+json">` 安全的 JSON，避免自动转义破坏引号同时阻断 `</script>` 注入。
fn json_ld_filter(value: Value) -> Result<Value, minijinja::Error> {
    let escaped = serialize_json_ld(&value).map_err(|error| {
        minijinja::Error::new(
            ErrorKind::InvalidOperation,
            format!("json_ld serialization failed: {error}"),
        )
    })?;
    Ok(Value::from_safe_string(escaped))
}

/// 渲染 `PageHead` 或同构模板映射为 `<head>` 安全 HTML 片段。
fn render_head_value(value: Value) -> Result<Value, minijinja::Error> {
    let raw = serde_json::to_value(&value).map_err(|error| {
        minijinja::Error::new(
            ErrorKind::InvalidOperation,
            format!("render_head input serialization failed: {error}"),
        )
    })?;
    let input: HeadInput = serde_json::from_value(raw).map_err(|error| {
        minijinja::Error::new(
            ErrorKind::InvalidOperation,
            format!("render_head expects a PageHead-compatible mapping: {error}"),
        )
    })?;
    let head = input.into_page_head().map_err(|error| {
        minijinja::Error::new(
            ErrorKind::InvalidOperation,
            format!("render_head json_ld serialization failed: {error}"),
        )
    })?;
    Ok(Value::from_safe_string(head.render_html()))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OpenGraphInput {
    title: Option<String>,
    description: Option<String>,
    #[serde(alias = "type")]
    kind: Option<String>,
    url: Option<String>,
    image: Option<String>,
    image_alt: Option<String>,
    image_width: Option<u32>,
    image_height: Option<u32>,
    published_time: Option<String>,
    modified_time: Option<String>,
    site_name: Option<String>,
    locale: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TwitterCardInput {
    card: Option<String>,
    title: Option<String>,
    description: Option<String>,
    image: Option<String>,
    site: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonLdEntry {
    Raw(String),
    Structured(serde_json::Value),
}

/// 兼容完整 `PageHead` 序列化结果与模板内省略空集合字段的局部映射。
#[derive(Default, Deserialize)]
#[serde(default)]
struct HeadInput {
    title: Option<String>,
    description: Option<String>,
    canonical: Option<String>,
    alternates: Vec<HeadAlternate>,
    markdown_alternate: Option<String>,
    preloads: Vec<HeadPreload>,
    robots: Option<String>,
    og: OpenGraphInput,
    twitter: TwitterCardInput,
    json_ld: Vec<JsonLdEntry>,
    extra_meta: Vec<(String, String)>,
}

impl HeadInput {
    fn into_page_head(self) -> Result<PageHead, serde_json::Error> {
        let mut head = PageHead {
            title: self.title,
            description: self.description,
            canonical: self.canonical,
            alternates: self.alternates,
            markdown_alternate: self.markdown_alternate,
            preloads: self.preloads,
            robots: self.robots,
            og: OpenGraph {
                title: self.og.title,
                description: self.og.description,
                kind: self.og.kind,
                url: self.og.url,
                image: self.og.image,
                image_alt: self.og.image_alt,
                image_width: self.og.image_width,
                image_height: self.og.image_height,
                published_time: self.og.published_time,
                modified_time: self.og.modified_time,
                site_name: self.og.site_name,
                locale: self.og.locale,
            },
            twitter: TwitterCard {
                card: self.twitter.card,
                title: self.twitter.title,
                description: self.twitter.description,
                image: self.twitter.image,
                site: self.twitter.site,
            },
            json_ld: Vec::with_capacity(self.json_ld.len()),
            extra_meta: self.extra_meta,
        };
        for entry in self.json_ld {
            match entry {
                JsonLdEntry::Raw(raw) => head = head.json_ld_raw(raw),
                JsonLdEntry::Structured(value) => head = head.json_ld(&value)?,
            }
        }
        Ok(head)
    }
}

#[cfg(test)]
mod tests {
    use crate::templates::Templates;
    use kxed_core::{OpenGraph, PageHead, TwitterCard};
    use serde_json::json;

    #[test]
    fn json_ld_filter_escapes_script_injection_and_keeps_valid_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("article.html"),
            r#"<script type="application/ld+json">{{ schema | json_ld }}</script>"#,
        )
        .expect("write template");
        let templates = Templates::fixed(dir.path(), None);
        let payload = "</script><script>alert(1)</script>&\u{2028}\u{2029}";
        let rendered = templates
            .render(
                "article.html",
                json!({
                    "schema": {
                        "@context": "https://schema.org",
                        "@type": "Article",
                        "headline": payload,
                    }
                }),
            )
            .expect("render article");
        let body = rendered.body();
        assert!(!body.contains("</script><script>"), "{body}");
        assert!(
            !body.contains("&quot;"),
            "JSON quotes must remain intact: {body}"
        );
        assert!(
            body.contains("\\u003c/script\\u003e\\u003cscript\\u003e"),
            "{body}"
        );
        assert!(body.contains("\\u0026\\u2028\\u2029"), "{body}");

        let inner = body
            .strip_prefix(r#"<script type="application/ld+json">"#)
            .and_then(|s| s.strip_suffix("</script>"))
            .expect("script wrapper");
        let parsed: serde_json::Value = serde_json::from_str(inner).expect("valid json");
        assert_eq!(parsed["headline"], payload);
    }

    #[test]
    fn render_head_function_and_page_head_filter_render_full_seo_tags() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("fn.html"),
            "<head>{{ render_head(head) }}</head>",
        )
        .expect("write fn template");
        std::fs::write(
            dir.path().join("filter.html"),
            "<head>{{ head | page_head }}</head>",
        )
        .expect("write filter template");
        let templates = Templates::fixed(dir.path(), None);
        let head = PageHead::new()
            .title("News & <Sports>")
            .description("Live \"scores\" & odds")
            .robots("index,follow")
            .canonical("https://example.test/en/news")
            .alternate("en", "https://example.test/en/news")
            .alternate("zh-CN", "https://example.test/zh/news")
            .og(OpenGraph {
                title: Some("OG Title".into()),
                description: Some("OG Desc".into()),
                kind: Some("article".into()),
                url: Some("https://example.test/en/news".into()),
                image: Some("https://example.test/cover.png".into()),
                site_name: Some("Example".into()),
                locale: Some("en_US".into()),
                ..OpenGraph::default()
            })
            .twitter(TwitterCard {
                card: Some("summary_large_image".into()),
                title: Some("TW Title".into()),
                description: Some("TW Desc".into()),
                image: Some("https://example.test/tw.png".into()),
                site: Some("@example".into()),
            })
            .meta("theme-color", "#112233")
            .json_ld(&json!({
                "@context": "https://schema.org",
                "name": "</script><script>x()</script>"
            }))
            .expect("serialize json_ld");

        let from_fn = templates
            .render("fn.html", json!({ "head": &head }))
            .expect("render fn");
        let from_filter = templates
            .render("filter.html", json!({ "head": &head }))
            .expect("render filter");
        assert_eq!(from_fn.body(), from_filter.body());

        let html = from_fn.body();
        assert!(
            html.contains("<title>News &amp; &lt;Sports&gt;</title>"),
            "{html}"
        );
        assert!(
            html.contains(
                r#"<meta name="description" content="Live &quot;scores&quot; &amp; odds">"#
            ),
            "{html}"
        );
        assert!(
            html.contains(r#"<meta name="robots" content="index,follow">"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<link rel="canonical" href="https://example.test/en/news">"#),
            "{html}"
        );
        assert!(
            html.contains(
                r#"<link rel="alternate" hreflang="zh-CN" href="https://example.test/zh/news">"#
            ),
            "{html}"
        );
        assert!(
            html.contains(r#"<meta property="og:type" content="article">"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<meta property="og:site_name" content="Example">"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<meta name="twitter:card" content="summary_large_image">"#),
            "{html}"
        );
        assert!(
            html.contains(r##"<meta name="theme-color" content="#112233">"##),
            "{html}"
        );
        assert!(
            html.contains(r#"<script type="application/ld+json">"#),
            "{html}"
        );
        assert!(!html.contains("</script><script>"), "{html}");
    }

    #[test]
    fn render_head_accepts_partial_inline_mapping_in_template() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join("partial.html"),
            r#"{{ render_head({"title": "Docs", "canonical": "https://example.test/docs", "og": {"type": "website"}, "json_ld": [{"@type": "WebSite"}]}) }}"#,
        )
        .expect("write partial template");
        let templates = Templates::fixed(dir.path(), None);
        let html = templates
            .render("partial.html", json!({}))
            .expect("render partial");
        let body = html.body();
        assert!(body.contains("<title>Docs</title>"), "{body}");
        assert!(
            body.contains(r#"<link rel="canonical" href="https://example.test/docs">"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<meta property="og:type" content="website">"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<script type="application/ld+json">{"@type":"WebSite"}</script>"#),
            "{body}"
        );
    }
}
