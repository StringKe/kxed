use super::{Document, DocumentError, HeadTag, Slot, THEME_ATTRIBUTE, THEME_STORAGE_KEY};
use crate::{Html, HtmlHtml};
use std::collections::BTreeMap;

fn main_slot() -> Slot {
    Slot::new(Document::MAIN_SLOT, "main", Html::trusted("<p>body</p>"))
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

/// 首屏防闪的唯一保证是这段脚本在 `</head>` 之前同步执行完。
#[test]
fn theme_bootstrap_is_inlined_in_head_before_the_body_opens() {
    let mut document = document();
    document.head.push(HeadTag::link("stylesheet", "/app.css"));
    let rendered = document.to_html().unwrap();
    let script = rendered.find(THEME_STORAGE_KEY).expect("bootstrap script");
    let head_end = rendered.find("</head>").expect("head end");
    assert!(script < head_end);
    assert!(rendered[..script].contains("/app.css"));
    assert!(rendered.contains(&format!("setAttribute(\"{THEME_ATTRIBUTE}\"")));
    assert!(!rendered.contains("<script defer"));
}

#[test]
fn component_css_cannot_close_its_style_element() {
    let assets = crate::Assets::default().styles([
        crate::style!(inline: ".a{}</style><script>alert(1)</script>"),
        crate::style!(inline: ".b{}</STYLE ><script>alert(2)</script>"),
    ]);
    let mut document = document();
    document.head = assets.head_tags("/_livecell");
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
        Slot::new(Document::TOPBAR_SLOT, "header", Html::trusted("<b>one</b>")),
    );
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(Document::TOPBAR_SLOT, "header", Html::trusted("<b>two</b>")),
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
            Html::trusted("<a href=\"/orders\">Orders</a>"),
        )
        .attribute("aria-label", "Navigation"),
    );
    document.put_slot_before(
        Document::SIDEBAR_SLOT,
        Slot::new(
            Document::TOPBAR_SLOT,
            "header",
            Html::trusted("<button>Menu</button>"),
        ),
    );
    document.put_slot_before(
        Document::MAIN_SLOT,
        Slot::new(
            Document::BREADCRUMB_SLOT,
            "nav",
            Html::trusted("<ol><li>Shop</li></ol>"),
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
