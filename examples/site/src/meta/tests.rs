use super::{PageMeta, SITE_DESCRIPTION};
use crate::pages::{docs::DocPage, home::HomePage, missing::MissingPage};
use kxed::plugins::livecell::elements::HtmlHtml;
use kxed::plugins::livecell::sdui::Html;
use kxed::plugins::livecell::{Document, HeadTag, LivecellRuntime, Slot, Viewer};

fn document(title: &str, head: Vec<HeadTag>) -> Document {
    Document {
        html: HtmlHtml::new(),
        title: title.to_owned(),
        head,
        body_attributes: Default::default(),
        body: vec![Slot::new(Document::MAIN_SLOT, "main", Html::text("正文"))],
    }
}

fn head_html(document: &Document) -> String {
    document
        .head
        .iter()
        .map(|tag| tag.to_html().expect("valid head tag"))
        .collect()
}

#[test]
fn a_page_gets_its_own_title_description_url_and_canonical_in_place_of_the_defaults() {
    let page = PageMeta::new("/docs/guide/start", "新建 Cargo.toml & \"main.rs\"").article();
    let title = "第一个应用 - kxed 文档";
    let mut doc = document(
        title,
        vec![HeadTag::meta_name("description", "站点通用说明")],
    );
    doc.merge_head(page.head_tags(title));
    let head = head_html(&doc);
    for expected in [
        r#"content="新建 Cargo.toml &amp; &quot;main.rs&quot;" name="description""#,
        r#"content="第一个应用 - kxed 文档" property="og:title""#,
        r#"content="https://kxed.dev/docs/guide/start" property="og:url""#,
        r#"href="https://kxed.dev/docs/guide/start" rel="canonical""#,
        r#"content="article" property="og:type""#,
        r#"content="第一个应用 - kxed 文档" name="twitter:title""#,
    ] {
        assert!(head.contains(expected), "{expected} is missing from {head}");
    }
    assert!(!head.contains("站点通用说明"), "{head}");
    assert_eq!(head.matches("name=\"description\"").count(), 1, "{head}");
}

#[test]
fn unlisted_page_emits_noindex_follow_without_canonical() {
    let mut missing = document("找不到页面 - kxed", Vec::new());
    missing.merge_head(PageMeta::unlisted("没有这个页面").head_tags("找不到页面 - kxed"));
    let head = head_html(&missing);
    assert!(
        !head.contains("canonical") && !head.contains("og:url"),
        "{head}"
    );
    assert!(
        head.contains(r#"content="noindex, follow" name="robots""#),
        "{head}"
    );
}

#[kxed::tokio::test]
async fn mounted_pages_emit_json_ld_markdown_alternate_faq_and_404_noindex() {
    let site = crate::checked_in_site();
    let runtime = LivecellRuntime::default();
    let home = site.clone();
    let docs = site.clone();
    let docs_sub = site.clone();
    let missing = site;
    runtime.page("/", move || HomePage::new(&home)).unwrap();
    runtime
        .page("/docs", move || DocPage::new(docs.clone()))
        .unwrap();
    runtime
        .page("/docs/{*path}", move || DocPage::new(docs_sub.clone()))
        .unwrap();
    runtime
        .page("/missing", move || MissingPage::new(missing.clone()))
        .unwrap();

    let layout = crate::layout();
    let render_head = |mounted: &kxed::plugins::livecell::MountedPage, fallback: &str| {
        let html = layout
            .document(mounted.chrome.title_or(fallback), mounted)
            .to_html()
            .expect("page html");
        html[..html.find("</head>").expect("head end")].to_owned()
    };

    let home_mounted = runtime.mount("/", None, Viewer::anonymous()).await.unwrap();
    let home_head = render_head(&home_mounted, "/");
    assert!(home_head.contains("SoftwareApplication"), "{home_head}");
    assert!(home_head.contains("Organization"), "{home_head}");

    let doc_mounted = runtime
        .mount("/docs/guide/start", None, Viewer::anonymous())
        .await
        .unwrap();
    let doc_head = render_head(&doc_mounted, "/docs/guide/start");
    assert!(!doc_head.contains(SITE_DESCRIPTION), "{doc_head}");
    assert!(doc_head.contains("TechArticle"), "{doc_head}");
    assert!(doc_head.contains("BreadcrumbList"), "{doc_head}");
    assert!(
        doc_head.contains(
            r#"href="https://kxed.dev/docs/guide/start.md" rel="alternate" type="text/markdown""#
        ),
        "{doc_head}"
    );

    let faq_mounted = runtime
        .mount("/docs/faq/troubleshooting", None, Viewer::anonymous())
        .await
        .unwrap();
    let faq_head = render_head(&faq_mounted, "/docs/faq/troubleshooting");
    assert!(faq_head.contains("FAQPage"), "{faq_head}");

    let missing_mounted = runtime
        .mount("/missing", None, Viewer::anonymous())
        .await
        .unwrap();
    let missing_head = render_head(&missing_mounted, "/missing");
    assert!(!missing_head.contains("canonical"), "{missing_head}");
    assert!(
        missing_head.contains(r#"content="noindex, follow" name="robots""#),
        "{missing_head}"
    );
}

#[test]
fn every_published_page_describes_itself_in_one_short_distinct_sentence() {
    let site = crate::checked_in_site();
    let mut seen = std::collections::HashMap::new();
    for doc in site.library.pages() {
        let description = doc.description();
        let length = description.chars().count();
        assert!(
            (8..=160).contains(&length),
            "{} has a {length}-char description: {description}",
            doc.route
        );
        if let Some(other) = seen.insert(description.clone(), doc.route.clone()) {
            assert!(
                doc.is_part()
                    || other.starts_with("/examples")
                    || doc.route.starts_with("/examples"),
                "{} and {other} share the description {description}",
                doc.route
            );
        }
    }
}
