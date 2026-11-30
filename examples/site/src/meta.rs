//! 每页自己的 `<head>` 元信息：description、canonical 与 Open Graph / Twitter 的标题、说明、地址。
//! 页面在 `LiveComponent::head` 返回 [`PageMeta::head_tags`]，由 `Layout::document` 合并进文档并覆盖站点默认标签；站点通用标签（图标、图片、站名、默认说明）在 `brand::head_tags`。

use crate::seo::ORIGIN;
use kxed::plugins::livecell::HeadTag;

/// 没有覆盖说明时站点使用的默认描述。
pub const SITE_DESCRIPTION: &str =
    "kxed 是 Rust backend framework。一份代码，一个 binary，一个或多个进程。";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageMeta {
    /// 页面在站内的路由；不收录的页面（404）没有，也就没有 canonical 与 og:url。
    path: Option<String>,
    description: String,
    article: bool,
}

impl PageMeta {
    pub fn new(path: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            path: Some(path.into()),
            description: description.into(),
            article: false,
        }
    }

    /// 文档与示例是文章，社交平台按 `og:type=article` 展示。
    pub fn article(mut self) -> Self {
        self.article = true;
        self
    }

    pub fn unlisted(description: impl Into<String>) -> Self {
        Self {
            path: None,
            description: description.into(),
            article: false,
        }
    }

    /// 生成页面级 `<head>` 标签，供 `LiveComponent::head` 直接返回。
    pub fn head_tags(&self, title: &str) -> Vec<HeadTag> {
        let mut tags = vec![
            HeadTag::meta_name("description", &self.description),
            HeadTag::meta_property("og:type", if self.article { "article" } else { "website" }),
            HeadTag::meta_property("og:title", title),
            HeadTag::meta_property("og:description", &self.description),
            HeadTag::meta_name("twitter:title", title),
            HeadTag::meta_name("twitter:description", &self.description),
        ];
        if let Some(path) = &self.path {
            let url = format!("{ORIGIN}{path}");
            tags.push(HeadTag::meta_property("og:url", &url));
            tags.push(HeadTag::canonical(url));
        }
        tags
    }
}

#[cfg(test)]
mod tests {
    use super::{PageMeta, SITE_DESCRIPTION};
    use crate::pages::{docs::DocPage, examples::ExamplesPage, missing::MissingPage};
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
        let mut document = document(
            title,
            vec![HeadTag::meta_name("description", "站点通用说明")],
        );
        document.merge_head(page.head_tags(title));
        let head = head_html(&document);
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
    fn the_home_page_is_canonical_at_the_root_and_an_unlisted_page_has_no_canonical() {
        let mut home = document("kxed", Vec::new());
        home.merge_head(PageMeta::new("/", "首页说明").head_tags("kxed"));
        assert!(head_html(&home).contains(r#"href="https://kxed.dev/" rel="canonical""#));

        let mut missing = document("找不到页面 - kxed", Vec::new());
        missing.merge_head(PageMeta::unlisted("没有这个页面").head_tags("找不到页面 - kxed"));
        let head = head_html(&missing);
        assert!(
            !head.contains("canonical") && !head.contains("og:url"),
            "{head}"
        );
        assert!(head.contains("没有这个页面"), "{head}");
    }

    #[kxed::tokio::test]
    async fn mounted_site_pages_emit_native_head_tags_without_hidden_template_markers() {
        let site = crate::checked_in_site();
        let runtime = LivecellRuntime::default();
        let docs = site.clone();
        let examples = site.clone();
        let missing = site;
        runtime
            .page("/docs", move || DocPage::new(docs.clone()))
            .expect("docs route");
        runtime
            .page("/examples", move || ExamplesPage::new(examples.clone()))
            .expect("examples route");
        runtime
            .page("/missing", move || MissingPage::new(missing.clone()))
            .expect("missing route");

        let layout = crate::layout();

        let docs_mounted = runtime
            .mount("/docs", None, Viewer::anonymous())
            .await
            .expect("mount docs");
        let docs_html = layout
            .document(docs_mounted.chrome.title_or("/docs"), &docs_mounted)
            .to_html()
            .expect("docs html");
        let docs_head = &docs_html[..docs_html.find("</head>").expect("head end")];
        assert!(!docs_html.contains("data-site-meta"), "{docs_html}");
        assert!(!docs_head.contains(SITE_DESCRIPTION), "{docs_head}");
        assert_eq!(
            docs_head.matches(r#"name="description""#).count(),
            1,
            "{docs_head}"
        );
        assert!(
            docs_head.contains(r#"href="https://kxed.dev/docs" rel="canonical""#),
            "{docs_head}"
        );
        assert!(
            docs_head.contains(r#"content="kxed 文档" property="og:title""#),
            "{docs_head}"
        );

        let examples_mounted = runtime
            .mount("/examples", None, Viewer::anonymous())
            .await
            .expect("mount examples");
        let examples_html = layout
            .document(
                examples_mounted.chrome.title_or("/examples"),
                &examples_mounted,
            )
            .to_html()
            .expect("examples html");
        assert!(!examples_html.contains("data-site-meta"), "{examples_html}");
        assert!(
            examples_html.contains(r#"href="https://kxed.dev/examples" rel="canonical""#),
            "{examples_html}"
        );

        let missing_mounted = runtime
            .mount("/missing", None, Viewer::anonymous())
            .await
            .expect("mount missing");
        let missing_html = layout
            .document(
                missing_mounted.chrome.title_or("/missing"),
                &missing_mounted,
            )
            .to_html()
            .expect("missing html");
        let missing_head = &missing_html[..missing_html.find("</head>").expect("head end")];
        assert!(!missing_html.contains("data-site-meta"), "{missing_html}");
        assert!(!missing_head.contains("canonical"), "{missing_head}");
        assert!(!missing_head.contains("og:url"), "{missing_head}");
        assert!(
            missing_head.contains("没有这个页面，可以从文档首页或搜索找到要看的内容。"),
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
}
