//! 搜索引擎与 AI 检索入口：`/robots.txt` 通过 `kxed::http::seo::RobotsTxt` 放行公开搜索与 AI 检索并指向 sitemap；
//! `/sitemap.xml` 按大区列出全部可收录页面并附带稳定的 `<lastmod>`。

use crate::library::Library;
use kxed::axum::http::header;
use kxed::axum::response::IntoResponse;
use kxed::http::seo::RobotsTxt;
use kxed::http::sitemap::{SitemapUrl, SitemapWriter};
use kxed::http::Router;
use kxed::prelude::*;
use std::sync::Arc;

/// 站点对外的地址，sitemap 与 canonical 地址都带它。
pub const ORIGIN: &str = "https://kxed.dev";

const CACHE_HOUR: &str = "public, max-age=3600";

pub fn routes(router: &mut Router, library: &Library) {
    let robots_doc = Arc::new(robots());
    let sitemap_xml: Arc<str> = sitemap(library).into();
    router
        .route(
            "/robots.txt",
            get(move || serve_robots(Arc::clone(&robots_doc))),
        )
        .route(
            "/sitemap.xml",
            get(move || text("application/xml; charset=utf-8", Arc::clone(&sitemap_xml))),
        );
}

async fn serve_robots(robots: Arc<RobotsTxt>) -> impl IntoResponse {
    (*robots).clone().into_response()
}

async fn text(content_type: &'static str, body: Arc<str>) -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, CACHE_HOUR),
        ],
        body.to_string(),
    )
}

pub fn robots() -> RobotsTxt {
    RobotsTxt::new()
        .user_agent("*")
        .allow("/")
        .disallow("/_site/")
        .allow_ai_search()
        .sitemap(format!("{ORIGIN}/sitemap.xml"))
}

/// 首页、文档首页，之后每个大区一段（落地页在前、文档与子页按阅读顺序），最后是示例目录与各个示例。
pub fn sitemap(library: &Library) -> String {
    let mut writer = SitemapWriter::new();
    let site_lastmod = library
        .pages()
        .iter()
        .filter_map(|doc| doc.lastmod.as_deref())
        .max();
    let mut push = |route: &str, lastmod: Option<&str>| {
        let mut entry = SitemapUrl::new(format!("{ORIGIN}{route}"));
        if let Some(date) = lastmod {
            entry = entry.lastmod(date);
        }
        writer
            .push(&entry)
            .expect("site routes are valid absolute sitemap URLs");
    };
    for route in ["/", "/components", "/docs"] {
        push(route, site_lastmod);
    }
    for section in library.sections() {
        let section_lastmod = library
            .pages()
            .iter()
            .filter(|doc| {
                library
                    .section_of(doc)
                    .is_some_and(|owner| owner.key == section.key)
            })
            .filter_map(|doc| doc.lastmod.as_deref())
            .max()
            .or(site_lastmod);
        push(&section.landing, section_lastmod);
        for doc in library.pages() {
            let in_section = library
                .section_of(doc)
                .is_some_and(|owner| owner.key == section.key);
            if in_section {
                push(&doc.route, doc.lastmod.as_deref());
            }
        }
    }
    let examples_lastmod = library
        .pages()
        .iter()
        .filter(|doc| doc.section.is_none())
        .filter_map(|doc| doc.lastmod.as_deref())
        .max()
        .or(site_lastmod);
    push("/examples", examples_lastmod);
    for doc in library.pages().iter().filter(|doc| doc.section.is_none()) {
        push(&doc.route, doc.lastmod.as_deref());
    }
    writer
        .finish_single()
        .expect("site catalog fits within a single sitemap chunk")
}

#[cfg(test)]
mod tests {
    use super::{robots, sitemap, ORIGIN};
    use kxed::http::seo::AI_SEARCH_BOTS;
    use std::collections::HashSet;

    fn extract_tag<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        let mut values = Vec::new();
        let mut rest = xml;
        while let Some(start) = rest.find(&open) {
            let after = &rest[start + open.len()..];
            let Some(end) = after.find(&close) else {
                break;
            };
            values.push(&after[..end]);
            rest = &after[end + close.len()..];
        }
        values
    }

    #[test]
    fn the_sitemap_lists_every_published_page_once_with_an_absolute_address_and_lastmod() {
        let library = crate::checked_in_site().library;
        let xml = sitemap(&library);
        let listed = extract_tag(&xml, "loc");
        let lastmods = extract_tag(&xml, "lastmod");
        assert_eq!(
            listed.len(),
            listed.iter().collect::<HashSet<_>>().len(),
            "a page is listed twice"
        );
        assert_eq!(
            listed.len(),
            lastmods.len(),
            "every listed page should carry a stable lastmod"
        );
        for date in &lastmods {
            assert_eq!(date.len(), 10, "expected YYYY-MM-DD, got {date}");
            assert_eq!(&date[4..5], "-");
            assert_eq!(&date[7..8], "-");
        }
        for doc in library.pages() {
            let address = format!("{ORIGIN}{}", doc.route);
            assert!(listed.contains(&address.as_str()), "{address} is missing");
        }
        for route in ["/", "/components", "/docs", "/docs/guide", "/examples"] {
            assert!(
                listed.contains(&format!("{ORIGIN}{route}").as_str()),
                "{route} is missing"
            );
        }
        assert!(listed.iter().all(|address| address.starts_with("https://")));
    }

    #[test]
    fn robots_allows_public_and_ai_search_and_points_at_the_sitemap() {
        let rendered = robots().render();
        assert!(rendered.contains("User-agent: *\nAllow: /\nDisallow: /_site/\n"));
        for bot in AI_SEARCH_BOTS {
            assert!(rendered.contains(&format!("User-agent: {bot}\n")), "{bot}");
        }
        assert!(rendered.contains(&format!("Sitemap: {ORIGIN}/sitemap.xml")));
    }
}
