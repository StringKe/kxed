mod head;
mod hooks;

use super::{Document, DocumentError, HeadTag, Slot};
use crate::{Html, HtmlHtml};
use serde_json::json;
use std::borrow::Cow;
use std::collections::BTreeMap;

fn main_slot() -> Slot {
    Slot::new(
        Document::MAIN_SLOT,
        "main",
        Html::dangerously_from_raw("<p>body</p>"),
    )
    .attribute("data-livecell-page", "page")
    .attribute("data-livecell-connection", "connection")
    .attribute("data-livecell-csrf", "csrf")
    .attribute("data-livecell-revision", "0")
    .attribute("data-livecell-endpoint", "/_livecell")
}

fn document() -> Document {
    Document {
        html: HtmlHtml::new(),
        title: "page".to_string(),
        head: Vec::new(),
        body_attributes: BTreeMap::new(),
        body: vec![main_slot()],
        hooks: Default::default(),
    }
}

#[test]
fn body_stays_bare_until_attributes_are_set() {
    let rendered = document().to_html().unwrap();
    assert!(rendered.contains("</head><body><main "));
}

#[test]
fn body_attributes_are_rendered_and_escaped() {
    let mut document = document();
    document.set_body_attribute("class", "kxed-panel \"wide\"");
    document.set_body_attribute("data-page", "orders");
    let rendered = document.to_html().unwrap();
    assert!(rendered.contains("<body class=\"kxed-panel &quot;wide&quot;\" data-page=\"orders\">"));
}

#[test]
fn body_attribute_names_cannot_break_the_tag() {
    let mut document = document();
    document.set_body_attribute("x onload", "alert(1)");
    assert_eq!(
        document.to_html(),
        Err(DocumentError::InvalidAttribute("x onload".to_string()))
    );
}

/// Document 只输出调用方给的 head，不自带任何内联脚本：页面 CSP 是 `script-src 'self'`。
#[test]
fn a_bare_document_carries_no_inline_script() {
    let rendered = document().to_html().unwrap();
    assert!(!rendered.contains("<script"), "{rendered}");
}

#[test]
fn head_css_cannot_close_its_style_element() {
    let mut document = document();
    document.head = [
        ".a{}</style><script>alert(1)</script>",
        ".b{}</STYLE ><script>alert(2)</script>",
    ]
    .into_iter()
    .map(|content| HeadTag::Style {
        attributes: BTreeMap::new(),
        content: Cow::Borrowed(content),
    })
    .collect();
    let rendered = document.to_html().unwrap();
    let lower = rendered.to_ascii_lowercase();

    assert_eq!(lower.matches("<style").count(), 2);
    assert_eq!(lower.matches("</style").count(), 2);
    assert!(rendered.contains(".a{}\\3C /style><script>alert(1)</script></style>"));
    assert!(rendered.contains(".b{}\\3C /STYLE ><script>alert(2)</script></style>"));
    for payload in ["alert(1)", "alert(2)"] {
        let at = rendered.find(payload).expect(payload);
        let open = lower[..at]
            .rfind("<style")
            .expect("style opens before the payload");
        let close = open + lower[open..].find("</style").expect("style closes");
        assert!(at < close, "{payload} escaped its style element");
    }
}

#[test]
fn chrome_slots_are_optional_and_keep_document_order() {
    let bare = document().to_html().unwrap();
    assert!(!bare.contains("<aside"));

    let mut document = document();
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(Document::SIDEBAR_SLOT, "aside", Html::default()),
    );
    document.put_slot_before(
        Document::SIDEBAR_SLOT,
        Slot::new(Document::TOPBAR_SLOT, "header", Html::default()),
    );
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(Document::BREADCRUMB_SLOT, "nav", Html::default()),
    );
    let rendered = document.to_html().unwrap();
    let order: Vec<usize> = ["<header", "<aside", "<nav>", "<main "]
        .into_iter()
        .map(|needle| rendered.find(needle).expect(needle))
        .collect();
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn putting_a_slot_twice_replaces_it_in_place() {
    let mut document = document();
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(
            Document::TOPBAR_SLOT,
            "header",
            Html::dangerously_from_raw("<b>one</b>"),
        ),
    );
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(
            Document::TOPBAR_SLOT,
            "header",
            Html::dangerously_from_raw("<b>two</b>"),
        ),
    );
    assert_eq!(document.body.len(), 2);
    let rendered = document.to_html().unwrap();
    assert!(rendered.contains("<b>two</b>"));
    assert!(!rendered.contains("<b>one</b>"));
    assert!(rendered.find("<header").unwrap() < rendered.find("<main ").unwrap());
}

#[test]
fn slot_lookup_finds_chrome_by_name() {
    let mut document = document();
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(Document::BREADCRUMB_SLOT, "nav", Html::default()),
    );
    assert_eq!(
        document
            .slot(Document::BREADCRUMB_SLOT)
            .map(|slot| slot.tag.as_str()),
        Some("nav")
    );
    assert!(document.slot(Document::SIDEBAR_SLOT).is_none());
    document
        .slot_mut(Document::BREADCRUMB_SLOT)
        .expect("breadcrumb")
        .attributes
        .insert("aria-label".to_string(), "path".to_string());
    assert!(document.to_html().unwrap().contains("aria-label=\"path\""));
}

/// 两个 main 会渲染出两份 data-livecell-page，浏览器 runtime 只挂其中一个。
#[test]
fn duplicate_slot_names_are_rejected() {
    let mut document = document();
    document.body.push(main_slot());
    assert_eq!(
        document.to_html(),
        Err(DocumentError::DuplicateSlot(
            Document::MAIN_SLOT.to_string()
        ))
    );
}

/// 地基二：三个 chrome slot 填了内容就渲染进各自的标签，一个都不填也照样出文档。
#[test]
fn chrome_slots_render_their_content_and_stay_optional() {
    let bare = document().to_html().expect("bare document");
    assert!(!bare.contains("<aside") && !bare.contains("<header") && !bare.contains("<nav"));

    let mut document = document();
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(
            Document::SIDEBAR_SLOT,
            "aside",
            Html::dangerously_from_raw("<a href=\"/orders\">Orders</a>"),
        )
        .attribute("aria-label", "Navigation"),
    );
    document.put_slot_before(
        Document::SIDEBAR_SLOT,
        Slot::new(
            Document::TOPBAR_SLOT,
            "header",
            Html::dangerously_from_raw("<button>Menu</button>"),
        ),
    );
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(
            Document::BREADCRUMB_SLOT,
            "nav",
            Html::dangerously_from_raw("<ol><li>Shop</li></ol>"),
        ),
    );
    document.set_body_attribute("data-kxed-panel", "admin");

    let rendered = document.to_html().expect("chrome document");
    assert!(rendered.contains("<body data-kxed-panel=\"admin\">"));
    assert!(rendered.contains("<header><button>Menu</button></header>"));
    assert!(rendered.contains("aria-label=\"Navigation\""));
    assert!(rendered.contains("<a href=\"/orders\">Orders</a></aside>"));
    assert!(rendered.contains("<nav><ol><li>Shop</li></ol></nav>"));
    assert!(rendered.contains("<p>body</p></main>"));
}

#[test]
fn json_ld_escapes_script_close_comment_ampersand_and_line_separators_as_valid_json() {
    let value = json!({
        "@context": "https://schema.org",
        "@type": "TechArticle",
        "headline": "A & B </script> </ScRiPt> <!-- comment -->",
        "body": "line1\u{2028}line2\u{2029}end",
    });
    let raw = serde_json::to_string(&value).expect("serialize");

    for tag in [HeadTag::json_ld(&value), HeadTag::json_ld_raw(raw)] {
        let html = tag.to_html().expect("valid json-ld tag");
        let payload = html
            .strip_prefix(r#"<script type="application/ld+json">"#)
            .and_then(|rest| rest.strip_suffix("</script>"))
            .expect("json-ld wrapper");
        assert!(!payload.contains("</script>"), "{payload}");
        assert!(!payload.contains("</ScRiPt>"), "{payload}");
        assert!(!payload.contains("<!--"), "{payload}");
        assert!(!payload.contains('&'), "{payload}");
        assert!(!payload.contains('\u{2028}'), "{payload}");
        assert!(!payload.contains('\u{2029}'), "{payload}");
        assert!(!payload.contains("\\x3c"), "{payload}");
        let parsed: serde_json::Value =
            serde_json::from_str(payload).expect("escaped json-ld remains valid json");
        assert_eq!(parsed, value);
    }
}

#[test]
fn head_tag_builders_render_expected_html_and_dynamic_content() {
    assert_eq!(
        HeadTag::meta_property("og:title", "A & B")
            .to_html()
            .unwrap(),
        r#"<meta content="A &amp; B" property="og:title">"#
    );
    assert_eq!(
        HeadTag::canonical("https://kxed.dev/docs")
            .to_html()
            .unwrap(),
        r#"<link href="https://kxed.dev/docs" rel="canonical">"#
    );
    assert_eq!(
        HeadTag::alternate_hreflang("zh-CN", "https://kxed.dev/zh/")
            .to_html()
            .unwrap(),
        r#"<link href="https://kxed.dev/zh/" hreflang="zh-CN" rel="alternate">"#
    );
    let color = "red";
    assert_eq!(
        HeadTag::inline_style(format!(".x{{color:{color}}}"))
            .to_html()
            .unwrap(),
        "<style>.x{color:red}</style>"
    );
    let payload = "<!-- </ScRiPt>";
    assert_eq!(
        HeadTag::inline_script(format!(r#"if (a < b) {{ log("{payload}"); }}"#))
            .to_html()
            .unwrap(),
        r#"<script>if (a < b) { log("\x3c!-- \x3c/ScRiPt>"); }</script>"#
    );
}

#[test]
fn merge_head_overwrites_duplicate_keys_without_clobbering_distinct_media_or_scripts() {
    let mut document = document();
    document.head = vec![
        HeadTag::meta_name("description", "站点默认"),
        HeadTag::meta_property("og:title", "默认标题"),
        HeadTag::canonical("https://kxed.dev/"),
        HeadTag::alternate_hreflang("en", "https://kxed.dev/en"),
        HeadTag::alternate_hreflang("zh-CN", "https://kxed.dev/zh"),
        HeadTag::Meta(BTreeMap::from([
            ("content".to_string(), "#1971c2".to_string()),
            (
                "media".to_string(),
                "(prefers-color-scheme: light)".to_string(),
            ),
            ("name".to_string(), "theme-color".to_string()),
        ])),
        HeadTag::Meta(BTreeMap::from([
            ("content".to_string(), "#141414".to_string()),
            (
                "media".to_string(),
                "(prefers-color-scheme: dark)".to_string(),
            ),
            ("name".to_string(), "theme-color".to_string()),
        ])),
        HeadTag::json_ld(&json!({"@type": "WebSite"})),
    ];

    document.merge_head([
        HeadTag::meta_name("description", "页面说明"),
        HeadTag::meta_property("og:title", "页面标题"),
        HeadTag::canonical("https://kxed.dev/docs"),
        HeadTag::alternate_hreflang("en", "https://kxed.dev/en/docs"),
        HeadTag::json_ld(&json!({"@type": "Article"})),
    ]);

    let html = document.to_html().unwrap();
    assert!(
        html.contains(r#"content="页面说明" name="description""#),
        "{html}"
    );
    assert!(!html.contains("站点默认"), "{html}");
    assert_eq!(html.matches(r#"name="description""#).count(), 1);
    assert!(
        html.contains(r#"content="页面标题" property="og:title""#),
        "{html}"
    );
    assert!(!html.contains("默认标题"), "{html}");
    assert!(
        html.contains(r#"href="https://kxed.dev/docs" rel="canonical""#),
        "{html}"
    );
    assert_eq!(html.matches(r#"rel="canonical""#).count(), 1);
    assert!(html.contains(r#"href="https://kxed.dev/en/docs" hreflang="en" rel="alternate""#));
    assert!(html.contains(r#"href="https://kxed.dev/zh" hreflang="zh-CN" rel="alternate""#));
    assert!(html.contains("#1971c2") && html.contains("#141414"));
    assert_eq!(html.matches(r#"type="application/ld+json""#).count(), 2);
}
