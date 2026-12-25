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
    assert!(
        html.contains(
            "<meta property=\"article:published_time\" content=\"2026-01-01T00:00:00Z\">"
        )
    );
    assert!(
        html.contains("<meta property=\"article:modified_time\" content=\"2026-01-02T00:00:00Z\">")
    );
    assert!(html.contains("<meta name=\"twitter:card\" content=\"summary_large_image\">"));
    assert!(!html.contains("</script><script>"));
    assert!(html.contains("\\u003c/script\\u003e\\u003cscript\\u003e"));
    assert!(html.contains("\\u0026\\u2028"));

    let parsed: serde_json::Value = serde_json::from_str(&head.json_ld[0]).unwrap();
    assert_eq!(
        parsed["name"],
        "</script><script>alert(1)</script>&\u{2028}"
    );

    let tags_html: String = head
        .to_head_tags()
        .iter()
        .map(|tag| tag.to_html().expect("valid head tag"))
        .collect();
    assert!(tags_html.contains("type=\"text/markdown\""));
    assert!(tags_html.contains("rel=\"preload\""));
    assert!(tags_html.contains("og:image:width"));
    assert!(tags_html.contains("article:published_time"));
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
fn deserializes_legacy_and_partial_page_head_mappings() {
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

    let partial = serde_json::json!({
        "title": "Docs",
        "og": { "type": "website" },
        "json_ld": [{ "@type": "WebSite" }]
    });
    let parsed_partial: PageHead = serde_json::from_value(partial).unwrap();
    assert_eq!(parsed_partial.og.kind.as_deref(), Some("website"));
    assert_eq!(parsed_partial.json_ld, vec![r#"{"@type":"WebSite"}"#]);
}

#[test]
fn page_head_and_head_tag_implement_render_ssr_consistently() {
    use kxed_view_core::{HtmlBuffer, RenderSsrExt};

    let head = PageHead::new()
        .title("A & <B>")
        .description("Desc 'quoted' & \"double\"")
        .canonical("https://example.test/?a=1&b=2")
        .og(OpenGraph {
            title: Some("OG".into()),
            image_width: Some(800),
            image_height: Some(600),
            ..Default::default()
        })
        .json_ld(&serde_json::json!({"x": "</script>&\u{2028}"}))
        .unwrap();

    assert_eq!(head.render_to_string(), head.render_html());

    let mut buf = HtmlBuffer::new();
    buf.push_static("<head>");
    head.write_to_buffer(&mut buf);
    buf.push_static("</head>");
    assert_eq!(buf.as_str(), format!("<head>{}</head>", head.render_html()));

    let tags = [
        HeadTag::charset("utf-8"),
        HeadTag::meta_name("description", "a & \"b\" 'c'"),
        HeadTag::canonical("https://example.test/a?x=1&y=2"),
        HeadTag::inline_style("body { content: '</STYLE>'; }"),
        HeadTag::inline_script("if (a < b) { const s = '</ScRiPt><!--'; }"),
        HeadTag::json_ld(&serde_json::json!({"end": "</script>\u{2029}"})),
    ];

    for tag in &tags {
        let via_to_html = tag.to_html().expect("valid tag");
        let via_ssr = tag.render_to_string();
        assert_eq!(via_ssr, via_to_html);

        let mut legacy = String::new();
        tag.write_html(&mut legacy);
        assert_eq!(legacy, via_to_html);
    }

    let style_html = tags[3].render_to_string();
    assert!(!style_html.to_ascii_lowercase().contains("</style>'"));
    assert!(style_html.contains("\\3C /STYLE>"));

    let script_html = tags[4].render_to_string();
    assert!(script_html.contains("if (a < b)"));
    assert!(!script_html.to_ascii_lowercase().contains("</script>'"));
    assert!(!script_html.contains("<!--"));
    assert!(script_html.contains("\\x3c/ScRiPt>\\x3c!--"));

    let json_html = tags[5].render_to_string();
    assert!(json_html.contains("\\u003c/script\\u003e\\u2029"));
}

#[test]
fn meta_http_equiv_keeps_attribute_order_escapes_and_deduplicates() {
    let tag = HeadTag::meta_http_equiv("refresh", "0;url=https://app.example.test/?a=1&b=2");
    assert_eq!(
        tag.to_html().expect("valid meta http-equiv"),
        r#"<meta http-equiv="refresh" content="0;url=https://app.example.test/?a=1&amp;b=2">"#
    );

    let mut head = vec![tag];
    HeadTag::upsert(
        &mut head,
        HeadTag::meta_http_equiv("REFRESH", "0;url=https://next.example.test/"),
    );
    assert_eq!(head.len(), 1);
    assert_eq!(
        head[0].to_html().expect("valid replaced meta"),
        r#"<meta http-equiv="REFRESH" content="0;url=https://next.example.test/">"#
    );
}
