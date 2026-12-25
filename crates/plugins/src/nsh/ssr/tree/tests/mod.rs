use super::*;
use nsh_core::{
    AccessibilityRole, AttachmentCopyText, LinkHref, Point, ScreenConfig, Size, TextLayout,
    TextLink, WebElement,
};
use serde_json::Value;

mod controls;

fn create(id: NodeId, kind: ViewKind) -> MountItem {
    MountItem::Create { id, kind }
}

fn insert(parent: NodeId, child: NodeId) -> MountItem {
    MountItem::Insert {
        parent,
        child,
        before: None,
    }
}

fn props(id: NodeId, props: ViewProps) -> MountItem {
    MountItem::ViewProps {
        id,
        props: Box::new(props),
    }
}

fn keyed(id: NodeId, key: &str) -> MountItem {
    props(
        id,
        ViewProps {
            test_id: Some(key.into()),
            ..ViewProps::default()
        },
    )
}

fn runs(id: NodeId, text: AttributedText) -> MountItem {
    MountItem::Text {
        id,
        text: Arc::new(text),
        layout: TextLayout(Arc::new(())),
        content: Bounds::default(),
    }
}

fn text(id: NodeId, value: &str) -> MountItem {
    let mut text = AttributedText::default();
    text.push(value, Default::default());
    runs(id, text)
}

fn frame(id: NodeId, x: f32, y: f32, w: f32, h: f32) -> MountItem {
    MountItem::Frame {
        id,
        frame: Bounds::new(
            Point::new(Points(x), Points(y)),
            Size::new(Points(w), Points(h)),
        ),
    }
}

fn mount(items: Vec<MountItem>) -> Document {
    let mut doc = Document::default();
    doc.apply(MountBatch { items });
    doc
}

#[test]
fn mounts_semantic_content_and_escapes_attributes() {
    let mut title = ViewProps::default();
    title.accessibility.role = AccessibilityRole::Header;
    title.accessibility.level = Some(1);
    let mut link = ViewProps {
        href: Some("/detail?q=a&b=2".into()),
        ..ViewProps::default()
    };
    link.accessibility.role = AccessibilityRole::Link;
    let body = ViewProps {
        web_element: Some(WebElement::P),
        test_id: Some("intro\"<a>".into()),
        ..ViewProps::default()
    };
    let page = mount(vec![
        create(2, ViewKind::Scroll),
        insert(ROOT_ID, 2),
        create(3, ViewKind::Text),
        insert(2, 3),
        props(3, title),
        text(3, "标题"),
        create(4, ViewKind::Text),
        insert(2, 4),
        props(4, body),
        text(4, "</p><script>"),
        create(5, ViewKind::Text),
        insert(2, 5),
        props(5, link),
        text(5, "详情"),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.starts_with("<div data-nsh-kind=\"scroll\""));
    assert!(html.contains("><h1 data-nsh-kind=\"text\""));
    assert!(html.contains(">标题</span></h1>"));
    assert!(html.contains("<p data-nsh-kind=\"text\" data-testid=\"intro&quot;&lt;a&gt;\""));
    assert!(html.contains("&lt;/p&gt;&lt;script&gt;"));
    assert!(html.contains("href=\"/detail?q=a&amp;b=2\""));
    assert!(html.ends_with(">详情</span></a></div>"));
}

#[test]
fn splits_links_at_utf16_boundaries_and_omits_unsafe_targets() {
    let mut body = AttributedText::default();
    body.push("🧭中文末尾", Default::default());
    for (index, href) in ["/中文", " jAvA\nScript:alert(1)"].iter().enumerate() {
        let start = 2 + index as u32 * 2;
        body.links.push(TextLink {
            start,
            end: start + 2,
            node: 3 + index as u32,
            events: Default::default(),
            focus_stop: true,
        });
        body.link_hrefs.push(LinkHref::new(index as u32, *href));
    }
    let page = mount(vec![
        create(2, ViewKind::Text),
        insert(ROOT_ID, 2),
        runs(2, body),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.contains(">🧭</span>"));
    assert!(html.contains("><a href=\"/中文\">中文</a></span>"));
    assert!(html.contains(">末尾</span>"));
    assert_eq!(html.matches("href=").count(), 1);
    assert!(!html.contains("alert(1)"));
}

#[test]
fn replays_moves_removals_and_logical_order_across_batches() {
    let mut page = mount(vec![
        create(2, ViewKind::View),
        insert(ROOT_ID, 2),
        create(3, ViewKind::Text),
        insert(2, 3),
        text(3, "后文"),
        create(4, ViewKind::Text),
        insert(2, 4),
        text(4, "开头"),
        create(5, ViewKind::Text),
        insert(2, 5),
        text(5, "删除"),
        MountItem::TreeOrder(vec![2, 4, 5, 3]),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.find("开头").unwrap() < html.find("后文").unwrap());
    let (first, second) = html.split_once("开头").unwrap();
    assert!(first.contains(r#"data-nsh-order="1""#));
    assert!(
        second
            .split_once("后文")
            .unwrap()
            .0
            .contains(r#"data-nsh-order="0""#)
    );
    page.apply(MountBatch {
        items: vec![
            MountItem::Remove { id: 4 },
            MountItem::Delete { id: 5 },
            insert(ROOT_ID, 3),
            text(3, "已更新"),
        ],
    });
    let html = page.render(&Value::Null).unwrap();
    assert!(!html.contains("开头") && !html.contains("删除") && !html.contains("后文"));
    assert!(html.contains("></div><div data-nsh-kind=\"text\""));
    assert_eq!(html.matches("已更新").count(), 1);
}

#[test]
fn boundaries_keep_fallback_content_and_defer_drawing() {
    let page = mount(vec![
        create(2, ViewKind::View),
        insert(ROOT_ID, 2),
        keyed(2, "kx:server:s"),
        create(3, ViewKind::Text),
        insert(2, 3),
        text(3, "服务端"),
        create(4, ViewKind::View),
        insert(ROOT_ID, 4),
        keyed(4, "kx:client:c"),
        create(5, ViewKind::Canvas),
        insert(4, 5),
        frame(5, 0.0, 0.0, 200.0, 100.0),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.contains("data-testid=\"kx:server:s\" data-nsh-boundary=\"server\""));
    assert!(html.contains("<div data-nsh-content><div data-nsh-kind=\"text\""));
    assert!(html.contains(">服务端</span></div></div></div>"));
    assert!(html.contains("data-testid=\"kx:client:c\" data-nsh-boundary=\"client\""));
    assert!(html.contains("<div data-nsh-content><div data-nsh-kind=\"canvas\""));
    assert!(html.contains("min-height:100px;"));
    assert!(!html.contains("<canvas"));
}

#[test]
fn projects_row_spacing_and_allows_wrapping() {
    let page = mount(vec![
        create(2, ViewKind::View),
        insert(ROOT_ID, 2),
        frame(2, 0.0, 0.0, 320.0, 40.0),
        create(3, ViewKind::Text),
        insert(2, 3),
        frame(3, 8.0, 10.0, 64.0, 20.0),
        text(3, "甲"),
        create(4, ViewKind::Text),
        insert(2, 4),
        frame(4, 84.0, 10.0, 100.0, 20.0),
        text(4, "乙"),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.contains("flex-flow:row wrap;"));
    assert!(html.contains("column-gap:min(10vw,12px);"));
    assert!(!html.contains("position:absolute;"));
}

#[test]
fn renders_only_the_current_screen_and_its_header() {
    let page = mount(vec![
        create(2, ViewKind::Stack),
        insert(ROOT_ID, 2),
        create(3, ViewKind::Screen),
        insert(2, 3),
        create(4, ViewKind::Text),
        insert(3, 4),
        text(4, "上个页面"),
        create(5, ViewKind::Screen),
        insert(2, 5),
        create(6, ViewKind::HeaderItem),
        insert(5, 6),
        create(7, ViewKind::Text),
        insert(6, 7),
        text(7, "页眉"),
        MountItem::ScreenConfig {
            id: 5,
            config: Box::new(ScreenConfig {
                header_view: Some(6),
                ..ScreenConfig::default()
            }),
        },
        create(8, ViewKind::Text),
        insert(5, 8),
        text(8, "主要内容"),
        create(9, ViewKind::Modal),
        insert(5, 9),
        create(10, ViewKind::Text),
        insert(9, 10),
        text(10, "弹窗内容"),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(!html.contains("上个页面") && !html.contains("弹窗内容"));
    assert_eq!(html.matches("页眉").count(), 1);
    assert!(html.find("页眉").unwrap() < html.find("主要内容").unwrap());
}

#[test]
fn preserves_nested_paragraph_content_and_attachment_copy_text() {
    let mut body = AttributedText::default();
    body.push("公式", Default::default());
    body.push_attachment(Size::default(), Default::default());
    body.copy_texts.push(AttachmentCopyText::new(2, "x < y"));
    let page = mount(vec![
        create(2, ViewKind::View),
        insert(ROOT_ID, 2),
        props(
            2,
            ViewProps {
                web_element: Some(WebElement::P),
                ..ViewProps::default()
            },
        ),
        create(3, ViewKind::Text),
        insert(2, 3),
        runs(3, body),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.starts_with("<div data-nsh-kind=\"view\" role=\"paragraph\">"));
    assert!(html.contains("公式x &lt; y"));
}

#[test]
fn rejects_duplicate_boundary_ids() {
    for key in ["kx:server:body", "kx:client:body"] {
        let page = mount(vec![
            create(2, ViewKind::View),
            insert(ROOT_ID, 2),
            keyed(2, key),
            create(3, ViewKind::View),
            insert(ROOT_ID, 3),
            keyed(3, key),
        ]);
        assert!(page.render(&Value::Null).unwrap_err().contains("重复"));
    }
}

#[test]
fn fails_instead_of_emitting_an_empty_or_inconsistent_shell() {
    assert!(Document::default().render(&Value::Null).is_err());
    let page = mount(vec![
        create(2, ViewKind::Text),
        insert(ROOT_ID, 2),
        insert(2, 77),
    ]);
    assert!(page.render(&Value::Null).unwrap_err().contains("77"));
}
