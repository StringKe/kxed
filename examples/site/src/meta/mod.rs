//! 每页 `<head>` 元信息：基于 `kxed::http::PageHead` 输出 description、canonical、Open Graph / Twitter、
//! `<link rel="alternate" type="text/markdown">`、JSON-LD（`SoftwareApplication`、`Organization`、`TechArticle`、`BreadcrumbList`、`FAQPage`）与 404 `noindex, follow`。

use crate::seo::ORIGIN;
use kxed::http::{ArticleJsonLd, OpenGraph, PageHead, SoftwareJsonLd, TwitterCard};
use kxed::plugins::livecell::HeadTag;
use kxed::serde_json::json;
use std::collections::BTreeMap;

/// 没有覆盖说明时站点使用的默认描述。
pub const SITE_DESCRIPTION: &str =
    "kxed 是 Rust backend framework。一份代码，一个 binary，一个或多个进程。";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageMeta {
    path: Option<String>,
    description: String,
    article: bool,
    robots: Option<String>,
    markdown_alternate: Option<String>,
    json_ld: Vec<String>,
}

impl PageMeta {
    pub fn new(path: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            path: Some(path.into()),
            description: description.into(),
            article: false,
            robots: None,
            markdown_alternate: None,
            json_ld: Vec::new(),
        }
    }

    pub fn home(description: impl Into<String>, version: &str, repository: &str) -> Self {
        let desc = description.into();
        let home_url = format!("{ORIGIN}/");
        let software = SoftwareJsonLd::new("kxed")
            .description(&desc)
            .url(&home_url)
            .application_category("DeveloperApplication")
            .operating_system("Linux, macOS, Windows")
            .software_version(version)
            .license("MIT OR Apache-2.0")
            .code_repository(repository);
        let org = json!({
            "@context": "https://schema.org",
            "@type": "Organization",
            "name": "kxed",
            "url": ORIGIN,
            "logo": format!("{ORIGIN}/brand/logo-mark.svg"),
            "sameAs": [repository],
        });
        let head = PageHead::new()
            .json_ld_software(&software)
            .json_ld(&org)
            .expect("organization JSON-LD is valid");
        Self {
            path: Some("/".to_owned()),
            description: desc,
            article: false,
            robots: None,
            markdown_alternate: None,
            json_ld: head.json_ld,
        }
    }

    /// 文档与示例是文章，社交平台按 `og:type=article` 展示。
    pub fn article(mut self) -> Self {
        self.article = true;
        self
    }

    pub fn markdown_alternate(mut self, route: &str) -> Self {
        self.markdown_alternate = Some(format!("{ORIGIN}{route}.md"));
        self
    }

    pub fn tech_article(mut self, headline: &str, date_modified: Option<&str>) -> Self {
        let url = self.path.as_deref().map(|p| format!("{ORIGIN}{p}"));
        let mut article = ArticleJsonLd::new(headline)
            .kind("TechArticle")
            .description(&self.description)
            .author("kxed");
        if let Some(ref href) = url {
            article = article.url(href);
        }
        if let Some(date) = date_modified {
            article = article.date_modified(date);
        }
        let head = PageHead::new().json_ld_article(&article);
        self.json_ld.extend(head.json_ld);
        self
    }

    pub fn breadcrumbs(mut self, items: &[(&str, &str)]) -> Self {
        let full: Vec<(&str, String)> = items
            .iter()
            .map(|(name, route)| (*name, format!("{ORIGIN}{route}")))
            .collect();
        let pairs: Vec<(&str, &str)> = full.iter().map(|(n, u)| (*n, u.as_str())).collect();
        let head = PageHead::new().json_ld_breadcrumbs(&pairs);
        self.json_ld.extend(head.json_ld);
        self
    }

    pub fn faq(mut self, items: &[(String, String)]) -> Self {
        if items.is_empty() {
            return self;
        }
        let pairs: Vec<(&str, &str)> = items
            .iter()
            .map(|(q, a)| (q.as_str(), a.as_str()))
            .collect();
        let head = PageHead::new().json_ld_faq(&pairs);
        self.json_ld.extend(head.json_ld);
        self
    }

    pub fn unlisted(description: impl Into<String>) -> Self {
        Self {
            path: None,
            description: description.into(),
            article: false,
            robots: Some("noindex, follow".to_owned()),
            markdown_alternate: None,
            json_ld: Vec::new(),
        }
    }

    pub fn page_head(&self, title: &str) -> PageHead {
        let url = self.path.as_deref().map(|path| format!("{ORIGIN}{path}"));
        let mut head = PageHead::new()
            .title(title)
            .description(&self.description)
            .og(OpenGraph {
                kind: Some(if self.article { "article" } else { "website" }.to_owned()),
                title: Some(title.to_owned()),
                description: Some(self.description.clone()),
                url: url.clone(),
                ..Default::default()
            })
            .twitter(TwitterCard {
                title: Some(title.to_owned()),
                description: Some(self.description.clone()),
                ..Default::default()
            });
        if let Some(href) = url {
            head = head.canonical(href);
        }
        if let Some(robots) = &self.robots {
            head = head.robots(robots);
        }
        if let Some(md) = &self.markdown_alternate {
            head = head.markdown_alternate(md);
        }
        head.json_ld = self.json_ld.clone();
        head
    }

    /// 生成页面级 `<head>` 标签，供 `LiveComponent::head` 直接返回。
    pub fn head_tags(&self, title: &str) -> Vec<HeadTag> {
        let head = self.page_head(title);
        let mut tags = Vec::new();
        if let Some(desc) = &head.description {
            tags.push(HeadTag::meta_name("description", desc));
        }
        if let Some(robots) = &head.robots {
            tags.push(HeadTag::meta_name("robots", robots));
        }
        if let Some(kind) = &head.og.kind {
            tags.push(HeadTag::meta_property("og:type", kind));
        }
        if let Some(og_title) = &head.og.title {
            tags.push(HeadTag::meta_property("og:title", og_title));
        }
        if let Some(og_desc) = &head.og.description {
            tags.push(HeadTag::meta_property("og:description", og_desc));
        }
        if let Some(tw_title) = &head.twitter.title {
            tags.push(HeadTag::meta_name("twitter:title", tw_title));
        }
        if let Some(tw_desc) = &head.twitter.description {
            tags.push(HeadTag::meta_name("twitter:description", tw_desc));
        }
        if let Some(og_url) = &head.og.url {
            tags.push(HeadTag::meta_property("og:url", og_url));
        }
        if let Some(canonical) = &head.canonical {
            tags.push(HeadTag::canonical(canonical));
        }
        if let Some(md) = &head.markdown_alternate {
            tags.push(HeadTag::Link(BTreeMap::from([
                ("href".to_owned(), md.clone()),
                ("rel".to_owned(), "alternate".to_owned()),
                ("type".to_owned(), "text/markdown".to_owned()),
            ])));
        }
        for payload in head.json_ld {
            tags.push(HeadTag::json_ld_raw(payload));
        }
        tags
    }
}

/// 从 FAQ Markdown 中提取 `### <问题>` 与简明答复，用于 `FAQPage` JSON-LD。
pub fn extract_faq_items(markdown: &str) -> Vec<(String, String)> {
    let mut items = Vec::new();
    let mut current_q: Option<String> = None;
    let mut answer = String::new();
    let mut in_code = false;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if let Some(q) = trimmed.strip_prefix("### ") {
            if let Some(prev_q) = current_q.take() {
                let text = answer.trim().to_owned();
                if !text.is_empty() {
                    items.push((prev_q, text));
                }
                answer.clear();
            }
            current_q = Some(q.trim().to_owned());
        } else if trimmed.starts_with("## ") {
            if let Some(prev_q) = current_q.take() {
                let text = answer.trim().to_owned();
                if !text.is_empty() {
                    items.push((prev_q, text));
                }
                answer.clear();
            }
        } else if current_q.is_some()
            && !trimmed.is_empty()
            && !trimmed.starts_with('|')
            && answer.chars().count() < 220
        {
            if !answer.is_empty() {
                answer.push(' ');
            }
            answer.push_str(trimmed.trim_start_matches("- "));
        }
    }
    if let Some(prev_q) = current_q {
        let text = answer.trim().to_owned();
        if !text.is_empty() {
            items.push((prev_q, text));
        }
    }
    items.truncate(12);
    items
}

#[cfg(test)]
mod tests;
