//! 每页自己的 head 元信息：description、canonical 与 Open Graph / Twitter 的标题、说明、地址。
//! Layout 的 head 变换看不到请求路径，页面在正文里放一个 `<template>` 标记（浏览器不渲染它），首屏文档生成后由 [`apply`] 读出标记并写进 head；站点通用的标签（图标、图片、站名）仍在 `brand::head_tags`。

use crate::brand::{link, meta};
use crate::seo::ORIGIN;
use kxed::plugins::livecell::elements::{HtmlTemplate, ToHtml};
use kxed::plugins::livecell::sdui::Html;
use kxed::plugins::livecell::{Document, HeadTag};

const MARKER: &str = "data-site-meta";
const PATH: &str = "data-site-path";
const DESCRIPTION: &str = "data-site-description";
const ARTICLE: &str = "data-site-article";

/// 没有标记的页面（错误页等）使用的说明。
const SITE_DESCRIPTION: &str =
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

    /// 正文里的标记元素：只带属性，没有内容。
    pub fn marker(&self) -> Html {
        let mut marker = HtmlTemplate::new()
            .attr(MARKER, "")
            .attr(DESCRIPTION, self.description.clone());
        if let Some(path) = &self.path {
            marker = marker.attr(PATH, path.clone());
        }
        if self.article {
            marker = marker.attr(ARTICLE, "");
        }
        marker.to_html()
    }

    fn read(html: &str) -> Option<Self> {
        let at = html.find(&format!(" {MARKER}=\"\""))?;
        let start = html[..at].rfind("<template")?;
        let tag = &html[start..at + html[at..].find('>')?];
        Some(Self {
            path: attribute(tag, PATH),
            description: attribute(tag, DESCRIPTION)?,
            article: tag.contains(&format!(" {ARTICLE}=\"")),
        })
    }

    fn tags(&self, title: &str) -> Vec<HeadTag> {
        let mut tags = vec![
            HeadTag::meta_name("description", &self.description),
            meta([
                ("content", if self.article { "article" } else { "website" }),
                ("property", "og:type"),
            ]),
            meta([("content", title), ("property", "og:title")]),
            meta([
                ("content", self.description.as_str()),
                ("property", "og:description"),
            ]),
            HeadTag::meta_name("twitter:title", title),
            HeadTag::meta_name("twitter:description", &self.description),
        ];
        if let Some(path) = &self.path {
            let url = format!("{ORIGIN}{path}");
            tags.push(meta([("content", url.as_str()), ("property", "og:url")]));
            tags.push(link([("href", url.as_str()), ("rel", "canonical")]));
        }
        tags
    }
}

/// 把页面标记对应的标签写进首屏文档的 head，替换同名的旧标签；找不到标记时只给通用说明。
pub fn apply(document: &mut Document) {
    let rendered = document
        .slot(Document::MAIN_SLOT)
        .map(|main| main.content.to_string())
        .unwrap_or_default();
    let page = PageMeta::read(&rendered).unwrap_or_else(|| PageMeta::unlisted(SITE_DESCRIPTION));
    document.head.retain(|tag| !is_page_tag(tag));
    document.head.extend(page.tags(&document.title));
}

fn is_page_tag(tag: &HeadTag) -> bool {
    match tag {
        HeadTag::Meta(attributes) => {
            attributes.get("name").is_some_and(|name| {
                matches!(
                    name.as_str(),
                    "description" | "twitter:title" | "twitter:description"
                )
            }) || attributes.get("property").is_some_and(|property| {
                matches!(
                    property.as_str(),
                    "og:type" | "og:title" | "og:description" | "og:url"
                )
            })
        }
        HeadTag::Link(attributes) => attributes.get("rel").is_some_and(|rel| rel == "canonical"),
        _ => false,
    }
}

/// 标记元素里一个属性的值，还原 HTML 转义。
fn attribute(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let value = &tag[start..start + tag[start..].find('"')?];
    Some(
        value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&"),
    )
}

#[cfg(test)]
mod tests {
    use super::{apply, PageMeta};
    use kxed::plugins::livecell::elements::HtmlHtml;
    use kxed::plugins::livecell::sdui::Html;
    use kxed::plugins::livecell::{Document, HeadTag, Slot};

    fn document(title: &str, main: Html, head: Vec<HeadTag>) -> Document {
        Document {
            html: HtmlHtml::new(),
            title: title.to_owned(),
            head,
            body_attributes: Default::default(),
            body: vec![Slot::new(Document::MAIN_SLOT, "main", main)],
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
        let mut document = document(
            "第一个应用 - kxed 文档",
            Html::fragment([page.marker(), Html::text("正文")]),
            vec![HeadTag::meta_name("description", "站点通用说明")],
        );
        apply(&mut document);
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
        let mut home = document("kxed", PageMeta::new("/", "首页说明").marker(), Vec::new());
        apply(&mut home);
        assert!(head_html(&home).contains(r#"href="https://kxed.dev/" rel="canonical""#));
        let mut missing = document(
            "找不到页面 - kxed",
            PageMeta::unlisted("没有这个页面").marker(),
            Vec::new(),
        );
        apply(&mut missing);
        let head = head_html(&missing);
        assert!(
            !head.contains("canonical") && !head.contains("og:url"),
            "{head}"
        );
        assert!(head.contains("没有这个页面"), "{head}");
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

    #[test]
    fn a_page_without_a_marker_falls_back_to_the_site_description() {
        let mut bare = document("x", Html::text("没有标记"), Vec::new());
        apply(&mut bare);
        assert!(head_html(&bare).contains("一份代码，一个 binary"));
    }
}
