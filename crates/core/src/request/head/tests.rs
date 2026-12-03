use super::*;

#[test]
fn renders_seo_tags_and_escapes_script_injection() {
    let head = PageHead::new()
        .title("News & <Sports>")
        .description("Live \"odds\" & scores")
        .canonical("https://example.test/en/news")
        .alternate("en", "https://example.test/en/news")
        .alternate("ar", "https://example.test/ar/news")
        .markdown_alternate("https://example.test/en/news.md")
        .preload(
            HeadPreload::new("/fonts/inter.woff2", "font")
                .mime_type("font/woff2")
                .crossorigin("anonymous"),
        )
        .robots("index,follow")
        .og(OpenGraph {
            title: Some("OG Title".into()),
            kind: Some("article".into()),
            image: Some("https://example.test/og.png".into()),
            image_alt: Some("Hero \"card\"".into()),
            image_width: Some(1200),
            image_height: Some(630),
            published_time: Some("2026-01-01T00:00:00Z".into()),
            modified_time: Some("2026-01-02T00:00:00Z".into()),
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
    assert!(
        html.contains("<meta name=\"description\" content=\"Live &quot;odds&quot; &amp; scores\">")
    );
    assert!(html.contains("<link rel=\"canonical\" href=\"https://example.test/en/news\">"));
    assert!(html.contains(
        "<link rel=\"alternate\" hreflang=\"ar\" href=\"https://example.test/ar/news\">"
    ));
    assert!(html.contains(
        "<link rel=\"alternate\" type=\"text/markdown\" href=\"https://example.test/en/news.md\">"
    ));
    assert!(html.contains(
        "<link rel=\"preload\" href=\"/fonts/inter.woff2\" as=\"font\" type=\"font/woff2\" crossorigin=\"anonymous\">"
    ));
    assert!(html.contains("<meta property=\"og:title\" content=\"OG Title\">"));
    assert!(html.contains("<meta property=\"og:image:alt\" content=\"Hero &quot;card&quot;\">"));
    assert!(html.contains("<meta property=\"og:image:width\" content=\"1200\">"));
    assert!(html.contains("<meta property=\"og:image:height\" content=\"630\">"));
    assert!(html
        .contains("<meta property=\"article:published_time\" content=\"2026-01-01T00:00:00Z\">"));
    assert!(
        html.contains("<meta property=\"article:modified_time\" content=\"2026-01-02T00:00:00Z\">")
    );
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

#[test]
fn typed_json_ld_helpers_emit_valid_schema_and_block_script_breakout() {
    let head = PageHead::new()
        .json_ld_breadcrumbs(&[
            ("Home", "https://example.test/"),
            ("Docs </script>", "https://example.test/docs"),
        ])
        .json_ld_article(
            &ArticleJsonLd::new("Guide </script>")
                .kind("TechArticle")
                .description("Deep dive")
                .url("https://example.test/docs/guide")
                .author("kxed")
                .date_published("2026-01-01")
                .date_modified("2026-02-01"),
        )
        .json_ld_faq(&[("Why kxed?", "Because </script> is escaped")])
        .json_ld_software(
            &SoftwareJsonLd::new("kxed")
                .application_category("DeveloperApplication")
                .operating_system("Linux, macOS")
                .software_version("0.1.0")
                .license("https://opensource.org/licenses/MIT")
                .code_repository("https://github.com/example/kxed"),
        );

    let html = head.render_html();
    assert!(!html.contains("</script><script>"));
    assert_eq!(head.json_ld.len(), 4);

    let bc: serde_json::Value = serde_json::from_str(&head.json_ld[0]).unwrap();
    assert_eq!(bc["@type"], "BreadcrumbList");
    assert_eq!(bc["itemListElement"][1]["position"], 2);
    assert_eq!(bc["itemListElement"][1]["name"], "Docs </script>");

    let art: serde_json::Value = serde_json::from_str(&head.json_ld[1]).unwrap();
    assert_eq!(art["@type"], "TechArticle");
    assert_eq!(art["headline"], "Guide </script>");
    assert_eq!(art["author"]["name"], "kxed");

    let faq: serde_json::Value = serde_json::from_str(&head.json_ld[2]).unwrap();
    assert_eq!(faq["@type"], "FAQPage");
    assert_eq!(
        faq["mainEntity"][0]["acceptedAnswer"]["text"],
        "Because </script> is escaped"
    );

    let sw: serde_json::Value = serde_json::from_str(&head.json_ld[3]).unwrap();
    assert_eq!(sw["@type"], "SoftwareApplication");
    assert_eq!(sw["name"], "kxed");
    assert_eq!(sw["applicationCategory"], "DeveloperApplication");
}

#[test]
fn deserializes_legacy_page_head_without_new_fields() {
    let legacy = serde_json::json!({
        "title": "Legacy",
        "description": null,
        "canonical": null,
        "alternates": [],
        "robots": null,
        "og": {
            "title": "Old OG",
            "description": null,
            "kind": null,
            "url": null,
            "image": null,
            "site_name": null,
            "locale": null
        },
        "twitter": {
            "card": null,
            "title": null,
            "description": null,
            "image": null,
            "site": null
        },
        "json_ld": [],
        "extra_meta": []
    });
    let parsed: PageHead = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.title.as_deref(), Some("Legacy"));
    assert_eq!(parsed.markdown_alternate, None);
    assert!(parsed.preloads.is_empty());
    assert_eq!(parsed.og.image_width, None);
}
