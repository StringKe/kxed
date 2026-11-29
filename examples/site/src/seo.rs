//! 搜索引擎入口：`/robots.txt` 放行全站并指向 sitemap，`/sitemap.xml` 按大区列出全部可收录页面。
//! 两份文本在启动时由文档目录生成一次，之后只是内存里的字节，不占 Livecell 的页面名额。

use crate::library::{escape, Library};
use kxed::axum::http::header;
use kxed::axum::response::IntoResponse;
use kxed::http::Router;
use kxed::prelude::*;
use std::fmt::Write;
use std::sync::Arc;

/// 站点对外的地址，sitemap 里的页面地址都带它。
pub const ORIGIN: &str = "https://kxed.dev";

const CACHE_HOUR: &str = "public, max-age=3600";

pub fn routes(router: &mut Router, library: &Library) {
    let robots: Arc<str> = robots().into();
    let sitemap: Arc<str> = sitemap(library).into();
    router
        .route(
            "/robots.txt",
            get(move || text("text/plain; charset=utf-8", Arc::clone(&robots))),
        )
        .route(
            "/sitemap.xml",
            get(move || text("application/xml; charset=utf-8", Arc::clone(&sitemap))),
        );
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

fn robots() -> String {
    format!("User-agent: *\nAllow: /\nDisallow: /_site/\n\nSitemap: {ORIGIN}/sitemap.xml\n")
}

/// 首页、文档首页，之后每个大区一段（落地页在前、文档与子页按阅读顺序），最后是示例目录与各个示例。
fn sitemap(library: &Library) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    let mut url = |route: &str| {
        let _ = writeln!(
            xml,
            "  <url><loc>{}</loc></url>",
            escape(&format!("{ORIGIN}{route}"))
        );
    };
    for route in ["/", "/components", "/docs"] {
        url(route);
    }
    for section in library.sections() {
        url(&section.landing);
        for doc in library.pages() {
            let in_section = library
                .section_of(doc)
                .is_some_and(|owner| owner.key == section.key);
            if in_section {
                url(&doc.route);
            }
        }
    }
    url("/examples");
    for doc in library.pages().iter().filter(|doc| doc.section.is_none()) {
        url(&doc.route);
    }
    xml.push_str("</urlset>\n");
    xml
}

#[cfg(test)]
mod tests {
    use super::{robots, sitemap, ORIGIN};
    use std::collections::HashSet;

    #[test]
    fn the_sitemap_lists_every_published_page_once_with_an_absolute_address() {
        let library = crate::checked_in_site().library;
        let xml = sitemap(&library);
        let listed: Vec<&str> = xml
            .lines()
            .filter_map(|line| {
                line.trim()
                    .strip_prefix("<url><loc>")?
                    .strip_suffix("</loc></url>")
            })
            .collect();
        assert_eq!(
            listed.len(),
            listed.iter().collect::<HashSet<_>>().len(),
            "a page is listed twice"
        );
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
    fn robots_allows_the_site_and_points_at_the_sitemap() {
        let robots = robots();
        assert!(robots.contains("Allow: /\n"));
        assert!(robots.contains(&format!("Sitemap: {ORIGIN}/sitemap.xml")));
    }
}
